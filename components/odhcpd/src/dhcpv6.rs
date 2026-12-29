//! Direct DHCPv6 server engine. Sockets and acknowledged route writes belong to the daemon.
use crate::config::{Config, HostConfig, PoolConfig};
use crate::leases::{hostname_valid, Lease, LeaseAddress, LeaseKind};
use crate::model::{remaining, Address, Clock, KernelState, Link, Prefix, Route, INFINITE};
use std::io;
use std::net::{Ipv6Addr, SocketAddrV6};

const CLIENT_ID: u16 = 1;
const SERVER_ID: u16 = 2;
const IA_NA: u16 = 3;
const IA_ADDR: u16 = 5;
const ORO: u16 = 6;
const STATUS: u16 = 13;
const RAPID_COMMIT: u16 = 14;
const IA_PD: u16 = 25;
const IA_PREFIX: u16 = 26;
const BOOTFILE_URL: u16 = 59;
const CLIENT_ARCH: u16 = 61;
const MAX_LEASES: usize = 4096;
const IA_REPLY_LIMIT: usize = 512;
// IPv6 payload length includes the eight-byte UDP header (no jumbograms).
const MAX_UDP_PAYLOAD: usize = u16::MAX as usize - 8;

pub struct RequestContext<'a> {
    pub source: SocketAddrV6,
    pub destination: Ipv6Addr,
    pub link: &'a Link,
    pub pool: &'a PoolConfig,
    pub config: &'a Config,
    pub clock: Clock,
}

#[derive(Debug, Default)]
pub struct DhcpOutcome {
    pub reply: Option<Vec<u8>>,
    /// Mirrors C's statefiles_write() event, independently of whether a reply
    /// is sent. Information Request and UseMulticast are not lease events.
    pub write_state: bool,
}

#[derive(Default)]
pub struct Dhcpv6 {
    leases: Vec<Lease>,
    // Successful kernel writes remain here until a successful deletion ACK.
    installed_routes: Vec<Route>,
    // Rollback copy of the two fields above for the transaction in progress.
    // Refilled with clone_from, so a steady-state request reuses its buffers
    // instead of allocating and freeing a full copy of the lease table.
    saved_leases: Vec<Lease>,
    saved_routes: Vec<Route>,
    // C's PD border per pool: how many subnet IDs it delegates from. C sets
    // it only when it sets up the interface or its address list changes, so
    // a prefix that merely deprecates leaves it, and the leases, alone.
    borders: Vec<(String, Option<u64>)>,
}

/// The kernel events after which C recomputes the PD border.
#[derive(Default)]
pub struct InterfaceEvents {
    /// Startup, a configuration reload or a resynchronisation: every pool.
    pub all: bool,
    /// Link events (`reload_services`).
    pub links: Vec<u32>,
    /// Address-list changes (`handle_addrlist_change`), which also move the
    /// prefixes now outside the border.
    pub addresses: Vec<u32>,
}

#[derive(Clone, Copy)]
struct OptionRef<'a> {
    code: u16,
    value: &'a [u8],
}

fn options(mut bytes: &[u8]) -> Option<Vec<OptionRef<'_>>> {
    let mut result = Vec::new();
    while !bytes.is_empty() {
        if bytes.len() < 4 || result.len() >= 1024 {
            return None;
        }
        let code = u16::from_be_bytes([bytes[0], bytes[1]]);
        let length = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
        if length > bytes.len() - 4 {
            return None;
        }
        if code == 0 {
            break;
        }
        result.push(OptionRef {
            code,
            value: &bytes[4..4 + length],
        });
        bytes = &bytes[4 + length..];
    }
    Some(result)
}

fn push_option(bytes: &mut Vec<u8>, code: u16, value: &[u8]) {
    bytes.extend_from_slice(&code.to_be_bytes());
    bytes.extend_from_slice(&(value.len() as u16).to_be_bytes());
    bytes.extend_from_slice(value);
}

fn status_option(bytes: &mut Vec<u8>, status: u16) {
    push_option(bytes, STATUS, &status.to_be_bytes());
}

fn deadline(now: u64, lifetime: u32) -> u64 {
    if lifetime == u32::MAX {
        INFINITE
    } else {
        now.saturating_add(lifetime as u64)
    }
}

fn cap(value: u32, maximum: u32) -> u32 {
    if maximum == 0 {
        value
    } else {
        value.min(maximum)
    }
}

fn server_id(context: &RequestContext<'_>) -> Vec<u8> {
    if let Some(duid) = &context.config.default_duid {
        return duid.clone();
    }
    let mut duid = vec![0, 3, 0, 1];
    duid.extend_from_slice(&context.link.mac);
    duid
}

pub fn dns_addresses(pool: &PoolConfig, link: &Link, now: u64) -> Vec<Ipv6Addr> {
    if !pool.dns.is_empty() {
        return pool.dns.clone();
    }
    if !pool.dns_service {
        return Vec::new();
    }
    let mut selected: Option<&Address> = None;
    for address in link
        .addresses
        .iter()
        .filter(|address| address.scope == 0 && remaining(address.valid_until, now) != 0)
    {
        let Some(previous) = selected else {
            selected = Some(address);
            continue;
        };
        let preferred = address.preferred_until;
        let previous_preferred = previous.preferred_until;
        if previous_preferred >= now && preferred < now {
            continue;
        }
        let ula = address.prefix().is_ula();
        let previous_ula = previous.prefix().is_ula();
        if ula && !previous_ula || ula == previous_ula && preferred > previous_preferred {
            selected = Some(address);
        }
    }
    selected
        .map(|address| address.address)
        .or_else(|| link.link_local())
        .into_iter()
        .collect()
}

fn wire_domains(domains: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for domain in domains {
        let mut name = Vec::new();
        let mut valid = true;
        for label in domain.trim_end_matches('.').split('.') {
            if label.is_empty() || label.len() > 63 {
                valid = false;
                break;
            }
            name.push(label.len() as u8);
            name.extend_from_slice(label.as_bytes());
        }
        if valid && name.len() < 255 {
            name.push(0);
            bytes.extend(name);
        }
    }
    bytes
}

fn request_hostname(parsed: &[OptionRef<'_>]) -> Option<Vec<u8>> {
    let fqdn = parsed.iter().rev().find(|option| option.code == 39)?.value;
    if fqdn.len() < 2 || fqdn.len() > 255 {
        return None;
    }
    let length = fqdn[1] as usize;
    if length == 0 || length > 63 || length > fqdn.len() - 2 {
        return None;
    }
    Some(fqdn[2..length + 2].to_vec())
}

fn host_for<'a>(config: &'a Config, duid: &[u8], iaid: u32) -> Option<&'a HostConfig> {
    if let Some(host) = config.hosts.iter().find(|host| {
        host.duids
            .iter()
            .any(|id| id.duid == duid && id.iaid.is_none_or(|value| value == iaid))
    }) {
        return Some(host);
    }
    let mac = match duid {
        [0, 1, ..] if duid.len() == 14 => &duid[8..14],
        [0, 3, ..] if duid.len() == 10 => &duid[4..10],
        _ => return None,
    };
    config.hosts.iter().find(|host| {
        host.macs
            .iter()
            .any(|candidate| candidate.as_slice() == mac)
    })
}

fn refresh_host(lease: &mut Lease, config: &Config, pool: &PoolConfig) -> bool {
    let current = host_for(config, &lease.duid, lease.iaid).or_else(|| {
        // Decline zeros the client's DUID but keeps its lease/config association
        // until quarantine expires. A host without a fixed IID is still dynamic.
        if lease.bound || lease.duid.iter().any(|byte| *byte != 0) {
            return None;
        }
        let previous = lease.configured_host.as_ref()?;
        config
            .hosts
            .iter()
            .find(|host| host.duids == previous.duids && host.macs == previous.macs)
    });
    let Some(previous) = lease.configured_host.as_ref() else {
        return current.is_none();
    };
    let Some(current) = current else { return false };
    if current.ignore_v6
        || previous.duids != current.duids
        || previous.macs != current.macs
        || previous.host_id != current.host_id
    {
        return false;
    }
    if previous != current {
        lease.hostname = current
            .hostname
            .as_ref()
            .map(|name| name.as_bytes().to_vec());
        lease.hostname_valid = lease.hostname.as_deref().is_some_and(hostname_valid);
        lease.lease_time = current.lease_time.unwrap_or(pool.lease_time);
        lease.configured_host = Some(current.clone());
    }
    true
}

fn valid_sources<'a>(
    link: &'a Link,
    pool: &PoolConfig,
    now: u64,
    kind: LeaseKind,
) -> Vec<&'a Address> {
    let addresses: Vec<_> = link
        .addresses
        .iter()
        .filter(|address| {
            address.scope == 0
                && address.length <= 96
                && address.flags & 0x20 == 0
                && remaining(address.preferred_until, now) != 0
                && remaining(address.valid_until, now) != 0
        })
        .collect();
    if kind == LeaseKind::Pd || pool.dhcpv6_assign_all {
        return addresses;
    }
    let preferred = addresses
        .iter()
        .max_by_key(|address| (address.preferred_until, address.address))
        .copied();
    addresses
        .into_iter()
        .filter(|address| {
            address.length > 64 || preferred.is_some_and(|best| std::ptr::eq(best, *address))
        })
        .collect()
}

fn allocated_address(source: &Address, lease: &Lease) -> Option<Ipv6Addr> {
    if lease.prefix_length <= source.length {
        return None;
    }
    if lease.kind == LeaseKind::Na {
        let bits = (128 - source.length).min(64);
        let mask = (1u128 << bits) - 1;
        Some(Ipv6Addr::from(
            (u128::from(source.address) & !mask) | (lease.assigned as u128 & mask),
        ))
    } else {
        // C projects an allocated subnet ID onto every shorter source address.
        // Allocation and `rehome_prefixes` keep the ID inside the PD pool; a /0
        // or /32 source must not be revalidated by a shift or have its upper
        // address bits lost.
        Some(Ipv6Addr::from(
            (u128::from(source.address) | ((lease.assigned as u128) << 64)) & (u128::MAX << 64),
        ))
    }
}

/// C's border assignment: how many /64 subnet IDs the PD pool holds. The
/// longest usable source prefix decides, because one ID is projected onto
/// every source. `None` when no source can be delegated from.
fn pd_border(link: &Link, pool: &PoolConfig, now: u64) -> Option<u64> {
    valid_sources(link, pool, now, LeaseKind::Pd)
        .into_iter()
        .map(|address| address.length)
        .filter(|length| (33..64).contains(length))
        .max()
        .map(|length| 1u64 << (64 - length))
}

/// The border C would use now: the one its last setup or address change
/// computed. A pool not set up yet (only in tests) uses the live value.
fn stored_border(
    borders: &[(String, Option<u64>)],
    pool: &PoolConfig,
    link: &Link,
    now: u64,
) -> Option<u64> {
    borders
        .iter()
        .find(|(name, _)| *name == pool.name)
        .map_or_else(|| pd_border(link, pool, now), |(_, border)| *border)
}

/// First fit for one prefix of `length` below `border`, trying `hint` first.
/// `occupied` holds the other leases' (subnet ID, span), in ID order.
fn place_pd(occupied: &[(u64, u64)], border: u64, length: u8, hint: u64) -> Option<u64> {
    let size = 1u64 << (64 - length);
    let free = hint > 0
        && hint.is_multiple_of(size)
        && hint.checked_add(size).is_some_and(|end| {
            end <= border
                && occupied
                    .iter()
                    .all(|(other, span)| end <= *other || hint >= other + span)
        });
    if free {
        return Some(hint);
    }
    let mut current = size;
    for (id, span) in occupied.iter().copied().chain(std::iter::once((border, 0))) {
        if current + size <= id.min(border) {
            return Some(current);
        }
        if id >= border {
            break;
        }
        current = current.max(id + span).div_ceil(size) * size;
    }
    None
}

fn pool_and_link<'a>(
    lease: &Lease,
    config: &'a Config,
    kernel: &'a KernelState,
) -> Option<(&'a PoolConfig, &'a Link)> {
    let pool = config
        .pools
        .iter()
        .find(|pool| pool.name == lease.pool && pool.dhcpv6)?;
    let device = pool.ifname.as_deref().unwrap_or(&lease.device);
    let link = kernel.links.iter().find(|link| link.name == device)?;
    Some((pool, link))
}

fn addresses_for(
    lease: &Lease,
    link: &Link,
    pool: &PoolConfig,
    now: u64,
    refresh: bool,
) -> Vec<LeaseAddress> {
    valid_sources(link, pool, now, lease.kind)
        .into_iter()
        .filter_map(|source| {
            let address = allocated_address(source, lease)?;
            let valid = remaining(source.valid_until, now);
            let preferred = remaining(source.preferred_until, now);
            // C clamps finite source lifetimes, but infinite sources bypass
            // those prefix caps. The configured lease time still bounds both.
            let valid = if valid == u32::MAX {
                valid
            } else {
                cap(valid, pool.max_valid_lifetime)
            }
            .min(lease.lease_time);
            let preferred = if preferred == u32::MAX {
                preferred
            } else {
                cap(preferred, pool.max_preferred_lifetime)
            }
            .min(valid);
            let mut result = LeaseAddress {
                address,
                length: lease.prefix_length,
                preferred_until: deadline(now, preferred),
                valid_until: deadline(now, valid),
            };
            if !refresh {
                result.preferred_until = result
                    .preferred_until
                    .min(lease.preferred_until)
                    .min(lease.valid_until);
                result.valid_until = result.valid_until.min(lease.valid_until);
            }
            Some(result)
        })
        .collect()
}

fn binding_routes(lease: &Lease) -> Vec<Route> {
    if lease.kind != LeaseKind::Pd || !lease.bound {
        return Vec::new();
    }
    lease
        .addresses
        .iter()
        .map(|address| Route {
            destination: Prefix::new(address.address, address.length).expect("allocated PD prefix"),
            source: Prefix::new(Ipv6Addr::UNSPECIFIED, 0).expect("zero prefix"),
            gateway: Some(*lease.peer.ip()),
            interface: lease.interface_index,
            table: 254,
            metric: 1024,
            kind: 1,
            protocol: 4,
        })
        .collect()
}

impl Dhcpv6 {
    pub fn leases(&self) -> &[Lease] {
        &self.leases
    }

    /// Offers (60s), Decline quarantine (3600s), and bound leases all use
    /// valid_until. Keep an already due value until reconcile removes it.
    pub fn next_expiry(&self) -> Option<u64> {
        self.leases
            .iter()
            .map(|lease| lease.valid_until)
            .filter(|until| *until != INFINITE)
            .min()
    }

    pub fn pending_routes(&self) -> &[Route] {
        &self.installed_routes
    }

    fn install_routes(
        &mut self,
        lease: &Lease,
        apply: &mut impl FnMut(&Route, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        for route in binding_routes(lease) {
            if !self.installed_routes.contains(&route) {
                apply(&route, true)?;
                self.installed_routes.push(route);
            }
        }
        Ok(())
    }

    /// Undo the transaction in progress: delete the routes it installed and
    /// restore the leases and routes saved before its first IA.
    fn roll_back(&mut self, apply: &mut impl FnMut(&Route, bool) -> io::Result<()>) {
        for route in &self.installed_routes {
            if !self.saved_routes.contains(route) {
                let _ = apply(route, false);
            }
        }
        std::mem::swap(&mut self.leases, &mut self.saved_leases);
        std::mem::swap(&mut self.installed_routes, &mut self.saved_routes);
    }

    fn remove_unused_routes(
        &mut self,
        apply: &mut impl FnMut(&Route, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let desired: Vec<_> = self.leases.iter().flat_map(binding_routes).collect();
        let mut error = None;
        self.installed_routes.retain(|route| {
            if desired.contains(route) {
                return true;
            }
            if let Err(failure) = apply(route, false) {
                if error.is_none() {
                    error = Some(failure);
                }
                true
            } else {
                false
            }
        });
        error.map_or(Ok(()), Err)
    }

    /// Run after a kernel/config update or an actual expiry/retry deadline.
    /// Failed deletions remain tracked.
    pub fn reconcile(
        &mut self,
        config: &Config,
        kernel: &KernelState,
        clock: Clock,
        apply: &mut impl FnMut(&Route, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let now = clock.seconds();
        let mut first_error = None;
        self.installed_routes
            .retain(|route| kernel.routes.contains(route));
        self.leases.retain_mut(|lease| {
            let Some((pool, link)) = pool_and_link(lease, config, kernel) else {
                return false;
            };
            if !link.running() || !lease.valid(now) || !refresh_host(lease, config, pool) {
                return false;
            }
            lease.device = link.name.clone();
            lease.interface_index = link.index;
            // C's ubus view enumerates the current prefix set for offers and
            // declined IIDs too. Only bound leases enter hosts/state exports.
            lease.addresses = addresses_for(lease, link, pool, now, false);
            true
        });
        for index in 0..self.leases.len() {
            let lease = self.leases[index].clone();
            if let Err(error) = self.install_routes(&lease, apply) {
                if first_error.is_none() {
                    first_error = Some(error);
                }
                // Do not publish an unreachable delegated prefix. The next reconcile
                // derives the desired addresses again from the live prefix pool.
                self.leases[index].addresses.retain(|address| {
                    self.installed_routes.iter().any(|route| {
                        route.destination
                            == Prefix::new(address.address, address.length).expect("lease prefix")
                            && route.interface == lease.interface_index
                            && route.gateway == Some(*lease.peer.ip())
                    })
                });
            }
        }
        if let Err(error) = self.remove_unused_routes(apply) {
            if first_error.is_none() {
                first_error = Some(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Record what C's interface events change: the PD border of each pool
    /// set up again or whose address list changed, then, for an address
    /// change, the prefixes that fell outside it.
    pub fn interface_events(
        &mut self,
        config: &Config,
        kernel: &KernelState,
        now: u64,
        events: &InterfaceEvents,
    ) {
        self.borders
            .retain(|(name, _)| config.pools.iter().any(|pool| pool.name == *name));
        for pool in config.pools.iter().filter(|pool| pool.dhcpv6) {
            let device = pool.ifname.as_deref().unwrap_or(&pool.name);
            let Some(link) = kernel.link(device) else {
                continue;
            };
            if !(events.all
                || events.links.contains(&link.index)
                || events.addresses.contains(&link.index))
            {
                continue;
            }
            let border = pd_border(link, pool, now);
            match self.borders.iter_mut().find(|(name, _)| *name == pool.name) {
                Some(entry) => entry.1 = border,
                None => self.borders.push((pool.name.clone(), border)),
            }
        }
        if !events.addresses.is_empty() {
            self.rehome_prefixes(config, kernel, now, &events.addresses);
        }
    }

    /// The subnet IDs the pool's prefix leases hold, in ID order.
    fn occupied_prefixes(&self, pool: &str, now: u64) -> Vec<(u64, u64)> {
        let mut occupied: Vec<_> = self
            .leases
            .iter()
            .filter(|lease| lease.pool == pool && lease.kind == LeaseKind::Pd && lease.valid(now))
            .map(|lease| (lease.assigned, 1u64 << (64 - lease.prefix_length)))
            .collect();
        occupied.sort_unstable();
        occupied
    }

    /// `handle_addrlist_change`: a smaller delegation from upstream shrinks the
    /// pool. A lease whose subnet ID fell outside it would now name someone
    /// else's prefix, so it moves to a free ID, or is dropped if none is left
    /// and the client's next Renew gets NoBinding. Only leases on `changed`
    /// links are checked.
    fn rehome_prefixes(
        &mut self,
        config: &Config,
        kernel: &KernelState,
        now: u64,
        changed: &[u32],
    ) {
        let mut outside = Vec::new();
        let borders = &self.borders;
        self.leases.retain(|lease| {
            let fits = lease.kind != LeaseKind::Pd
                || pool_and_link(lease, config, kernel).is_none_or(|(pool, link)| {
                    !changed.contains(&link.index)
                        || stored_border(borders, pool, link, now)
                            .is_some_and(|border| lease.assigned < border)
                });
            if !fits {
                outside.push(lease.clone());
            }
            fits
        });
        // The C walks its ID-ordered list and pushes each of these onto the head
        // of another, so the highest ID gets the first free one.
        let moved = !outside.is_empty();
        outside.sort_by_key(|lease| std::cmp::Reverse(lease.assigned));
        for mut lease in outside {
            let Some((pool, link)) = pool_and_link(&lease, config, kernel) else {
                continue;
            };
            let occupied = self.occupied_prefixes(&lease.pool, now);
            let Some(assigned) = stored_border(&self.borders, pool, link, now)
                .and_then(|border| place_pd(&occupied, border, lease.prefix_length, 0))
            else {
                continue;
            };
            lease.assigned = assigned;
            lease.addresses = addresses_for(&lease, link, pool, now, false);
            self.leases.push(lease);
        }
        if moved {
            self.sort_leases();
        }
    }

    /// The C keeps each interface's list in ID order, addresses first; ubus and
    /// the lease files show that order.
    fn sort_leases(&mut self) {
        self.leases.sort_by_key(|lease| {
            (
                lease.pool.clone(),
                lease.kind == LeaseKind::Pd,
                lease.assigned,
            )
        });
    }

    fn allocate_na(&self, context: &RequestContext<'_>, duid: &[u8], fixed: u64) -> Option<u64> {
        let used = |id| {
            self.leases.iter().any(|lease| {
                lease.pool == context.pool.name
                    && lease.kind == LeaseKind::Na
                    && lease.assigned == id
                    && lease.valid(context.clock.seconds())
            })
        };
        if fixed != 0 {
            return (!used(fixed)).then_some(fixed);
        }
        let end = if context.pool.hostid_length >= 64 {
            u64::MAX
        } else {
            (1u64 << context.pool.hostid_length) - 1
        };
        let size = end.checked_sub(0x100)?.checked_add(1)?;
        let mut seed = [0u8; 8];
        let tail = &duid[duid.len().saturating_sub(6)..];
        seed[..tail.len()].copy_from_slice(tail);
        let mut state = u64::from_le_bytes(seed);
        let mut draw = || {
            state = state.wrapping_mul(0x5deece66d).wrapping_add(0xb) & ((1 << 48) - 1);
            (state >> 16) as u32
        };
        let random = (u64::from(draw()) << 32) | u64::from(draw());
        let mut id = 0x100 + random % size;
        for _ in 0..100 {
            let reserved = id == 0
                || id & 0xffffffffff000000 == 0x02005efffe000000
                || id & 0xffffffffffffff80 == 0xfdffffffffffff80;
            if !reserved && !used(id) && !context.config.hosts.iter().any(|host| host.host_id == id)
            {
                return Some(id);
            }
            id = if id == end { 0x100 } else { id + 1 };
        }
        None
    }

    fn allocate_pd(
        &self,
        context: &RequestContext<'_>,
        requested: u8,
        hint: u32,
    ) -> Option<(u64, u8)> {
        let now = context.clock.seconds();
        let border = stored_border(&self.borders, context.pool, context.link, now)?;
        let occupied = self.occupied_prefixes(&context.pool.name, now);
        (requested.max(context.pool.pd_min_len).clamp(33, 64)..=64).find_map(|length| {
            place_pd(&occupied, border, length, u64::from(hint)).map(|id| (id, length))
        })
    }

    /// The route callback must return only after the kernel ACK. A failed PD
    /// installation yields NoPrefixAvail, never a successful binding reply.
    pub fn handle(
        &mut self,
        packet: &[u8],
        context: RequestContext<'_>,
        apply: &mut impl FnMut(&Route, bool) -> io::Result<()>,
    ) -> DhcpOutcome {
        self.handle_packet(packet, context, apply)
            .unwrap_or_default()
    }

    fn handle_packet(
        &mut self,
        packet: &[u8],
        context: RequestContext<'_>,
        apply: &mut impl FnMut(&Route, bool) -> io::Result<()>,
    ) -> Option<DhcpOutcome> {
        if packet.len() < 4
            || !context.pool.dhcpv6
            || !matches!(packet[0], 1 | 3 | 4 | 5 | 6 | 8 | 9 | 11)
        {
            return None;
        }
        let message = packet[0];
        let parsed = options(&packet[4..])?;
        // Validate every IA before changing state, including later IAs in a packet.
        for option in parsed
            .iter()
            .filter(|option| matches!(option.code, IA_NA | IA_PD))
        {
            if option.value.len() < 12 {
                return None;
            }
            options(&option.value[12..])?;
        }
        let server = server_id(&context);
        if parsed
            .iter()
            .any(|option| option.code == SERVER_ID && option.value != server)
        {
            return None;
        }
        let client = parsed
            .iter()
            .rev()
            .find(|option| option.code == CLIENT_ID)
            .map(|option| option.value);
        if let Some(client) = client {
            if parsed
                .iter()
                .filter(|option| matches!(option.code, IA_NA | IA_PD))
                .any(|ia| {
                    let iaid =
                        u32::from_be_bytes(ia.value[..4].try_into().expect("validated IA header"));
                    host_for(context.config, client, iaid).is_some_and(|host| host.ignore_v6)
                })
            {
                return None;
            }
        }
        if client == Some(server.as_slice()) {
            return None;
        }
        if !context.destination.is_multicast() && matches!(message, 1 | 4 | 6 | 11) {
            return None;
        }
        let rapid = message == 1 && parsed.iter().any(|option| option.code == RAPID_COMMIT);
        let mut reply = vec![
            if message == 1 && !rapid { 2 } else { 7 },
            packet[1],
            packet[2],
            packet[3],
        ];
        push_option(&mut reply, SERVER_ID, &server);
        if let Some(client) = client.filter(|client| client.len() <= 130) {
            push_option(&mut reply, CLIENT_ID, client);
        }
        if !context.destination.is_multicast() && matches!(message, 3 | 5 | 8 | 9) {
            status_option(&mut reply, 5);
            return Some(DhcpOutcome {
                reply: Some(reply),
                write_state: false,
            });
        }
        push_option(
            &mut reply,
            if message == 11 { 83 } else { 82 },
            &60u32.to_be_bytes(),
        );
        if rapid {
            push_option(&mut reply, RAPID_COMMIT, &[]);
        }
        let dns: Vec<_> = dns_addresses(context.pool, context.link, context.clock.seconds())
            .into_iter()
            .flat_map(|address| address.octets())
            .collect();
        // Reject before changing leases: the option length must not wrap when
        // an administrator configures more than 4095 IPv6 DNS addresses.
        if dns.len() > u16::MAX as usize {
            return None;
        }
        if !dns.is_empty() {
            push_option(&mut reply, 23, &dns);
        }
        let domains = wire_domains(&context.pool.domains);
        if !domains.is_empty() {
            push_option(&mut reply, 24, &domains);
        }
        let mut ias = Vec::new();
        let mut write_state = false;
        let mut rollback = false;
        if message == 11 {
            push_option(&mut ias, 32, &600u32.to_be_bytes());
        } else if let Some(duid) = client.filter(|client| (10..=130).contains(&client.len())) {
            self.saved_leases.clone_from(&self.leases);
            self.saved_routes.clone_from(&self.installed_routes);
            let hostname = request_hostname(&parsed);
            let mut confirm_on_link = true;
            let loop_res = (|| -> Option<()> {
                for ia in parsed
                    .iter()
                    .filter(|option| matches!(option.code, IA_NA | IA_PD))
                {
                    let kind = if ia.code == IA_NA {
                        LeaseKind::Na
                    } else {
                        LeaseKind::Pd
                    };
                    let iaid = u32::from_be_bytes(ia.value[..4].try_into().ok()?);
                    let suboptions = options(&ia.value[12..])?;
                    let host = host_for(context.config, duid, iaid);
                    if host.is_some_and(|host| host.ignore_v6) {
                        return None;
                    }
                    let mut existing = self.leases.iter().position(|lease| {
                        lease.pool == context.pool.name
                            && lease.kind == kind
                            && lease.duid == duid
                            && lease.iaid == iaid
                            && lease.valid(context.clock.seconds())
                    });
                    if let Some(index) = existing {
                        if !refresh_host(&mut self.leases[index], context.config, context.pool) {
                            self.leases.remove(index);
                            existing = None;
                        }
                    }
                    if message == 4 {
                        let has_address = kind == LeaseKind::Na
                            && suboptions
                                .iter()
                                .any(|option| option.code == IA_ADDR && option.value.len() >= 24);
                        if has_address && !on_link(&suboptions, kind, &context) {
                            confirm_on_link = false;
                        } else if !has_address
                            || !existing.is_some_and(|index| self.leases[index].bound)
                        {
                            return None;
                        }
                        continue;
                    }
                    let status = if matches!(message, 5 | 8 | 9) && existing.is_none() {
                        3
                    } else {
                        0
                    };
                    let mut candidate = existing.map(|index| self.leases[index].clone());
                    if matches!(message, 8 | 9) && status == 0 {
                        let index = existing?;
                        let fixed_iid = self.leases[index]
                            .configured_host
                            .as_ref()
                            .is_some_and(|host| host.host_id == self.leases[index].assigned);
                        if message == 8 || kind == LeaseKind::Na && fixed_iid {
                            self.leases.remove(index);
                        } else if kind == LeaseKind::Na {
                            let lease = &mut self.leases[index];
                            lease.bound = false;
                            lease.duid.fill(0);
                            lease.valid_until = context.clock.seconds() + 3600;
                            lease.addresses = addresses_for(
                                lease,
                                context.link,
                                context.pool,
                                context.clock.seconds(),
                                false,
                            );
                        }
                        continue;
                    }
                    let mut status = status;
                    if status == 0 && candidate.is_none() {
                        // A configured DUID without IAID permits an NA to move from
                        // one client interface/IAID to another, as in C's host match.
                        if kind == LeaseKind::Na
                            && host.is_some_and(|host| {
                                host.duids
                                    .iter()
                                    .any(|entry| entry.duid == duid && entry.iaid.is_none())
                            })
                        {
                            self.leases.retain(|lease| {
                                !(lease.pool == context.pool.name
                                    && lease.kind == kind
                                    && lease.duid == duid
                                    && lease.is_static)
                            });
                            existing = None;
                        }
                        let permitted = if kind == LeaseKind::Na {
                            context.pool.dhcpv6_na && (context.pool.dynamic_dhcp || host.is_some())
                        } else {
                            context.pool.dhcpv6_pd && context.pool.dynamic_dhcp
                        };
                        if permitted && self.leases.len() < MAX_LEASES {
                            let assignment = if kind == LeaseKind::Na {
                                self.allocate_na(
                                    &context,
                                    duid,
                                    host.map_or(0, |host| host.host_id),
                                )
                                .map(|id| (id, 128))
                            } else {
                                let hint = suboptions.iter().rfind(|option| {
                                    option.code == IA_PREFIX && option.value.len() >= 25
                                });
                                let length = hint
                                    .filter(|option| option.value[8] != 0)
                                    .map_or(62, |option| option.value[8])
                                    .min(64);
                                let hint = hint.map_or(0, |option| {
                                    u32::from_be_bytes(
                                        option.value[13..17]
                                            .try_into()
                                            .expect("prefix option length"),
                                    )
                                });
                                self.allocate_pd(&context, length, hint)
                            };
                            if let Some((assigned, prefix_length)) = assignment {
                                candidate = Some(Lease {
                                    pool: context.pool.name.clone(),
                                    device: context.link.name.clone(),
                                    interface_index: context.link.index,
                                    duid: duid.to_vec(),
                                    iaid,
                                    kind,
                                    assigned,
                                    prefix_length,
                                    hostname: None,
                                    hostname_valid: false,
                                    bound: false,
                                    is_static: host.is_some(),
                                    configured_host: host.cloned(),
                                    lease_time: host
                                        .and_then(|host| host.lease_time)
                                        .unwrap_or(context.pool.lease_time),
                                    valid_until: context.clock.seconds(),
                                    preferred_until: context.clock.seconds(),
                                    peer: context.source,
                                    addresses: Vec::new(),
                                });
                            }
                        }
                        if candidate.is_none() {
                            status = if kind == LeaseKind::Na { 2 } else { 6 };
                        }
                    }
                    if status == 0 && message == 3 && !on_link(&suboptions, kind, &context) {
                        status = 4;
                    }
                    if let Some(lease) = candidate.as_mut().filter(|_| status == 0) {
                        // C resolves a host override or the current interface
                        // default on every reply. A pool reload must affect an
                        // existing binding's next Renew/Rebind without rewriting
                        // the deadline it was previously promised.
                        lease.lease_time = host
                            .and_then(|host| host.lease_time)
                            .unwrap_or(context.pool.lease_time);
                        lease.interface_index = context.link.index;
                        lease.device = context.link.name.clone();
                        lease.addresses = addresses_for(
                            lease,
                            context.link,
                            context.pool,
                            context.clock.seconds(),
                            true,
                        );
                        // C fails an IA only when nothing was assigned or the
                        // interface has no global address. An assignment whose
                        // prefixes are all deprecated succeeds with no address.
                        if !(existing.is_some() && matches!(message, 5 | 6))
                            && !context
                                .link
                                .addresses
                                .iter()
                                .any(|address| address.scope == 0)
                        {
                            status = if kind == LeaseKind::Na { 2 } else { 6 };
                        } else {
                            lease.valid_until = lease
                                .addresses
                                .iter()
                                .map(|address| address.valid_until)
                                .fold(
                                    deadline(
                                        context.clock.seconds(),
                                        cap(lease.lease_time, context.pool.max_valid_lifetime),
                                    ),
                                    u64::min,
                                );
                            lease.preferred_until = lease
                                .addresses
                                .iter()
                                .map(|address| address.preferred_until)
                                .fold(
                                    deadline(
                                        context.clock.seconds(),
                                        cap(lease.lease_time, context.pool.max_preferred_lifetime),
                                    ),
                                    u64::min,
                                );
                            lease.bound = message != 1 || rapid;
                            if matches!(message, 1 | 3 | 6) {
                                let name = host
                                    .and_then(|host| host.hostname.as_ref())
                                    .map(|name| name.as_bytes().to_vec())
                                    .or_else(|| hostname.clone());
                                if let Some(name) = name {
                                    lease.hostname_valid = hostname_valid(&name);
                                    lease.hostname = Some(name);
                                }
                            }
                        }
                    }
                    let mut encoded = encode_ia(
                        ia.code,
                        iaid,
                        status,
                        candidate.as_ref(),
                        &suboptions,
                        matches!(message, 5 | 6),
                        context.clock.seconds(),
                    );
                    if ias.len() + encoded.len() > IA_REPLY_LIMIT {
                        break;
                    }
                    if status == 0 {
                        if let Some(lease) = candidate.as_ref() {
                            if self.install_routes(lease, apply).is_err() {
                                status = 6;
                                encoded = encode_ia(
                                    ia.code,
                                    iaid,
                                    status,
                                    candidate.as_ref(),
                                    &suboptions,
                                    matches!(message, 5 | 6),
                                    context.clock.seconds(),
                                );
                                if ias.len() + encoded.len() > IA_REPLY_LIMIT {
                                    break;
                                }
                            }
                        }
                    }
                    ias.extend(encoded);
                    if status == 0 {
                        let mut lease = candidate?;
                        if !lease.bound {
                            lease.valid_until = context.clock.seconds() + 60;
                        }
                        if let Some(index) = existing {
                            self.leases[index] = lease;
                        } else {
                            self.leases.push(lease);
                        }
                    }
                }
                Some(())
            })();
            if loop_res.is_none() {
                self.roll_back(apply);
                return None;
            }
            rollback = true;
            if message == 4 {
                status_option(&mut ias, if confirm_on_link { 0 } else { 4 });
            } else if matches!(message, 8 | 9) {
                status_option(&mut ias, 0);
            }
            write_state = true;
        }
        if matches!(message, 4 | 6) && ias.is_empty() {
            self.sort_leases();
            let _ = self.remove_unused_routes(apply);
            return Some(DhcpOutcome {
                reply: None,
                write_state,
            });
        }
        reply.extend(ias);
        // Like the image, take the first architecture from the last usable
        // option 61. This is independent of the option request list.
        if !context.config.boot_urls.is_empty() {
            let urls = &context.config.boot_urls;
            let arch = parsed
                .iter()
                .rev()
                .filter(|o| o.code == CLIENT_ARCH)
                .find_map(|o| o.value.first_chunk::<2>().copied())
                .map(u16::from_be_bytes);
            if let Some(url) = arch.and_then(|a| urls.get(&Some(a)).or_else(|| urls.get(&None))) {
                push_option(&mut reply, BOOTFILE_URL, url.as_bytes());
            }
        }
        let requested = parsed
            .iter()
            .find(|option| option.code == ORO)
            .map(|option| option.value)
            .unwrap_or_default();
        if context.config.enable_tz {
            for (code, text) in [
                (41u16, context.config.timezone.as_ref()),
                (42, context.config.zonename.as_ref()),
            ] {
                if requested
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .any(|bytes| *bytes == code.to_be_bytes())
                {
                    if let Some(text) = text.filter(|text| !text.is_empty()) {
                        push_option(&mut reply, code, text.as_bytes());
                    }
                }
            }
        }
        if reply.len() > MAX_UDP_PAYLOAD {
            if rollback {
                self.roll_back(apply);
            }
            return Some(DhcpOutcome {
                reply: None,
                write_state: false,
            });
        }
        self.sort_leases();
        let _ = self.remove_unused_routes(apply);
        Some(DhcpOutcome {
            reply: Some(reply),
            write_state,
        })
    }
}

fn on_link(options: &[OptionRef<'_>], kind: LeaseKind, context: &RequestContext<'_>) -> bool {
    options.iter().all(|option| {
        let (address, length) = if kind == LeaseKind::Na
            && option.code == IA_ADDR
            && option.value.len() >= 24
        {
            (
                Ipv6Addr::from(<[u8; 16]>::try_from(&option.value[..16]).expect("IAADDR length")),
                128,
            )
        } else if kind == LeaseKind::Pd && option.code == IA_PREFIX && option.value.len() >= 25 {
            (
                Ipv6Addr::from(
                    <[u8; 16]>::try_from(&option.value[9..25]).expect("IAPREFIX length"),
                ),
                option.value[8],
            )
        } else {
            return true;
        };
        valid_sources(context.link, context.pool, context.clock.seconds(), kind)
            .iter()
            .any(|source| source.length <= length && source.prefix().contains(address))
    })
}

fn encode_ia(
    code: u16,
    iaid: u32,
    status: u16,
    lease: Option<&Lease>,
    previous: &[OptionRef<'_>],
    invalidate: bool,
    now: u64,
) -> Vec<u8> {
    let mut body = iaid.to_be_bytes().to_vec();
    let preferred = lease
        .filter(|_| status == 0)
        .map_or(0, |lease| remaining(lease.preferred_until, now));
    let (t1, t2) = if preferred == u32::MAX {
        (u32::MAX, u32::MAX)
    } else if lease.is_some() && status == 0 {
        (
            ((preferred as u64 * 5 / 10) as u32).max(1),
            ((preferred as u64 * 8 / 10) as u32).max(1),
        )
    } else {
        (0, 0)
    };
    body.extend_from_slice(&t1.to_be_bytes());
    body.extend_from_slice(&t2.to_be_bytes());
    if status != 0 {
        status_option(&mut body, status);
    } else if let Some(lease) = lease {
        for address in &lease.addresses {
            encode_address(&mut body, lease.kind, address, now);
        }
        if invalidate {
            for option in previous {
                let prior = if code == IA_NA && option.code == IA_ADDR && option.value.len() >= 24 {
                    Some((
                        Ipv6Addr::from(
                            <[u8; 16]>::try_from(&option.value[..16]).expect("IAADDR length"),
                        ),
                        128,
                    ))
                } else if code == IA_PD && option.code == IA_PREFIX && option.value.len() >= 25 {
                    Some((
                        Ipv6Addr::from(
                            <[u8; 16]>::try_from(&option.value[9..25]).expect("IAPREFIX length"),
                        ),
                        option.value[8],
                    ))
                } else {
                    None
                };
                if let Some((address, length)) = prior.filter(|(address, length)| {
                    !lease
                        .addresses
                        .iter()
                        .any(|current| current.address == *address && current.length == *length)
                }) {
                    encode_address(
                        &mut body,
                        lease.kind,
                        &LeaseAddress {
                            address,
                            length,
                            preferred_until: now,
                            valid_until: now,
                        },
                        now,
                    );
                }
            }
        }
    }
    let mut result = Vec::new();
    push_option(&mut result, code, &body);
    result
}

fn encode_address(output: &mut Vec<u8>, kind: LeaseKind, address: &LeaseAddress, now: u64) {
    let preferred = remaining(address.preferred_until, now).to_be_bytes();
    let valid = remaining(address.valid_until, now).to_be_bytes();
    let mut body = Vec::with_capacity(25);
    if kind == LeaseKind::Na {
        body.extend_from_slice(&address.address.octets());
        body.extend_from_slice(&preferred);
        body.extend_from_slice(&valid);
        push_option(output, IA_ADDR, &body);
    } else {
        body.extend_from_slice(&preferred);
        body.extend_from_slice(&valid);
        body.push(address.length);
        body.extend_from_slice(&address.address.octets());
        push_option(output, IA_PREFIX, &body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HostDuid;

    const CLIENT: &[u8] = &[0, 3, 0, 1, 2, 3, 4, 5, 6, 7];

    fn fixture() -> (Config, Link) {
        let mut pool = PoolConfig::new("lan");
        pool.ifname = Some("br-lan".into());
        pool.dhcpv6 = true;
        let config = Config {
            pools: vec![pool],
            timezone: Some("CET-1CEST,M3.5.0,M10.5.0/3".into()),
            zonename: Some("Europe/Berlin".into()),
            ..Config::default()
        };
        let link = Link {
            name: "br-lan".into(),
            index: 7,
            flags: 0x41,
            mtu: 1500,
            mac: [0x02, 0, 0, 0, 0, 1],
            addresses: vec![
                Address {
                    address: "2001:db8:1::1".parse().unwrap(),
                    length: 64,
                    preferred_until: 10_000,
                    valid_until: 20_000,
                    flags: 0,
                    scope: 0,
                },
                Address {
                    address: "fd00:1::1".parse().unwrap(),
                    length: 60,
                    preferred_until: INFINITE,
                    valid_until: INFINITE,
                    flags: 0,
                    scope: 0,
                },
            ],
        };
        (config, link)
    }

    fn context<'a>(config: &'a Config, link: &'a Link) -> RequestContext<'a> {
        RequestContext {
            source: "[fe80::10%7]:546".parse().unwrap(),
            destination: "ff02::1:2".parse().unwrap(),
            link,
            pool: &config.pools[0],
            config,
            clock: Clock {
                monotonic_ms: 100_000,
                unix_seconds: 2_000_000_000,
            },
        }
    }

    fn packet(message: u8, kind: u16, iaid: u32, old: Option<LeaseAddress>) -> Vec<u8> {
        let mut packet = vec![message, 0x12, 0x34, 0x56];
        push_option(&mut packet, CLIENT_ID, CLIENT);
        let mut ia = iaid.to_be_bytes().to_vec();
        ia.extend_from_slice(&[0; 8]);
        if let Some(old) = old {
            encode_address(
                &mut ia,
                if kind == IA_NA {
                    LeaseKind::Na
                } else {
                    LeaseKind::Pd
                },
                &old,
                100,
            );
        }
        push_option(&mut packet, kind, &ia);
        packet
    }

    fn ia_status(reply: &[u8], kind: u16) -> u16 {
        let options = options(&reply[4..]).unwrap();
        let ia = options.iter().find(|option| option.code == kind).unwrap();
        super::options(&ia.value[12..])
            .unwrap()
            .iter()
            .find(|option| option.code == STATUS)
            .map_or(0, |status| {
                u16::from_be_bytes(status.value.try_into().unwrap())
            })
    }

    #[test]
    fn expiry_tracks_offer_bound_lease_and_decline_without_a_periodic_tick() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        assert_eq!(engine.next_expiry(), None);
        engine.handle(
            &packet(1, IA_NA, 1, None),
            context(&config, &link),
            &mut |_, _| Ok(()),
        );
        assert_eq!(engine.next_expiry(), Some(160));
        engine.handle(
            &packet(3, IA_NA, 1, None),
            context(&config, &link),
            &mut |_, _| Ok(()),
        );
        assert!(engine.leases()[0].bound);
        assert_eq!(engine.next_expiry(), Some(engine.leases()[0].valid_until));
        engine.handle(
            &packet(9, IA_NA, 1, None),
            context(&config, &link),
            &mut |_, _| Ok(()),
        );
        assert!(!engine.leases()[0].bound);
        assert_eq!(engine.next_expiry(), Some(3700));
        let kernel = KernelState {
            links: vec![link],
            routes: vec![],
        };
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 3_699_000,
                    unix_seconds: 0,
                },
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert_eq!(engine.next_expiry(), Some(3700));
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 3_700_000,
                    unix_seconds: 0,
                },
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert_eq!(engine.next_expiry(), None);
    }

    #[test]
    fn rapid_commit_has_two_na_addresses_and_no_reconfigure_handshake() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let mut packet = packet(1, IA_NA, 1, None);
        push_option(&mut packet, RAPID_COMMIT, &[]);
        push_option(&mut packet, 20, &[]); // Client Reconfigure Accept.
        let reply = engine
            .handle(&packet, context(&config, &link), &mut |_, _| {
                panic!("NA must not write routes")
            })
            .reply
            .unwrap();
        assert_eq!(reply[0], 7);
        assert_eq!(&reply[1..4], &[0x12, 0x34, 0x56]);
        assert!(engine.leases()[0].bound);
        assert_eq!(engine.leases()[0].addresses.len(), 2);
        assert!(options(&reply[4..])
            .unwrap()
            .iter()
            .all(|option| !matches!(option.code, 11 | 20)));
        assert_eq!(engine.leases()[0].preferred_until, 2800);
        assert_eq!(engine.leases()[0].valid_until, 5500);
    }

    #[test]
    fn pd_uses_ula_space_only_and_requires_route_ack() {
        let (config, link) = fixture();
        let mut failed = Dhcpv6::default();
        let reply = failed
            .handle(
                &packet(3, IA_PD, 3, None),
                context(&config, &link),
                &mut |_, _| Err(io::Error::other("injected ACK failure")),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_PD), 6);
        assert!(failed.leases().is_empty());
        let mut engine = Dhcpv6::default();
        let mut operations = Vec::new();
        let reply = engine
            .handle(
                &packet(3, IA_PD, 3, None),
                context(&config, &link),
                &mut |route, add| {
                    operations.push((route.clone(), add));
                    Ok(())
                },
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_PD), 0);
        assert_eq!(operations.len(), 1);
        assert_eq!(
            operations[0].0.destination,
            Prefix::new("fd00:1:0:4::".parse().unwrap(), 62).unwrap()
        );
        assert_eq!(operations[0].0.protocol, 4);
        assert_eq!(engine.leases()[0].addresses.len(), 1);
    }

    #[test]
    fn pd_reply_projects_every_shorter_source_like_c() {
        let (config, mut link) = fixture();
        link.addresses = [("2001:db8::1", 0), ("2001:db8:1::1", 32), ("fd00:1::1", 60)]
            .into_iter()
            .map(|(address, length)| Address {
                address: address.parse().unwrap(),
                length,
                preferred_until: INFINITE,
                valid_until: INFINITE,
                flags: 0,
                scope: 0,
            })
            .collect();
        let mut engine = Dhcpv6::default();
        let mut routes = Vec::new();
        let reply = engine
            .handle(
                &packet(1, IA_PD, 1, None),
                context(&config, &link),
                &mut |route, add| {
                    routes.push((route.destination, add));
                    Ok(())
                },
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_PD), 0);
        let reply_options = options(&reply[4..]).unwrap();
        let ia = reply_options
            .iter()
            .find(|option| option.code == IA_PD)
            .unwrap();
        let actual: Vec<_> = options(&ia.value[12..])
            .unwrap()
            .iter()
            .filter(|option| option.code == IA_PREFIX)
            .map(|option| {
                assert_eq!(option.value.len(), 25);
                (
                    Ipv6Addr::from(<[u8; 16]>::try_from(&option.value[9..]).unwrap()),
                    option.value[8],
                )
            })
            .collect();
        // Exact 25.12.6 C wire reply for these same three source addresses.
        let expected: Vec<_> = ["2001:db8:0:4::", "2001:db8:1:4::", "fd00:1:0:4::"]
            .into_iter()
            .map(|address| (address.parse::<Ipv6Addr>().unwrap(), 62))
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(engine.leases()[0].addresses.len(), 3);
        assert!(routes.is_empty(), "SOLICIT must not install unbound routes");
        engine.handle(
            &packet(3, IA_PD, 1, None),
            context(&config, &link),
            &mut |route, add| {
                routes.push((route.destination, add));
                Ok(())
            },
        );
        assert_eq!(
            routes,
            expected
                .into_iter()
                .map(|(address, length)| (Prefix::new(address, length).unwrap(), true))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn renew_withdraws_old_address_even_when_all_prefixes_disappear() {
        let (config, mut link) = fixture();
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        let old = engine.leases()[0].addresses[0].clone();
        link.addresses.clear();
        let reply = engine
            .handle(
                &packet(5, IA_NA, 1, Some(old.clone())),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_NA), 0);
        let parsed = options(&reply[4..]).unwrap();
        let ia = parsed.iter().find(|option| option.code == IA_NA).unwrap();
        let addresses = options(&ia.value[12..]).unwrap();
        assert_eq!(addresses.len(), 1);
        assert_eq!(&addresses[0].value[..16], &old.address.octets());
        assert_eq!(&addresses[0].value[16..24], &[0; 8]);
    }

    #[test]
    fn failed_route_delete_is_retained_and_retried_after_release() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_PD, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        engine
            .handle(
                &packet(8, IA_PD, 1, None),
                context(&config, &link),
                &mut |_, add| {
                    assert!(!add);
                    Err(io::Error::other("delete failed"))
                },
            )
            .reply
            .unwrap();
        assert!(engine.leases().is_empty());
        assert_eq!(engine.pending_routes().len(), 1);
        let mut retries = 0;
        let kernel = KernelState {
            links: vec![link],
            routes: engine.pending_routes().to_vec(),
        };
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 101_000,
                    unix_seconds: 2_000_000_001,
                },
                &mut |_, add| {
                    assert!(!add);
                    retries += 1;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(retries, 1);
        assert!(engine.pending_routes().is_empty());
    }

    #[test]
    fn malformed_later_ia_does_not_create_first_lease() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let mut packet = packet(3, IA_NA, 1, None);
        push_option(&mut packet, IA_PD, &[0; 11]);
        assert!(engine
            .handle(&packet, context(&config, &link), &mut |_, _| panic!(
                "no route writes"
            ))
            .reply
            .is_none());
        assert!(engine.leases().is_empty());
    }

    #[test]
    fn requested_timezone_defaults_and_information_request_without_clientid() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let mut packet = vec![11, 1, 2, 3];
        push_option(&mut packet, ORO, &[0, 41, 0, 42]);
        let reply = engine
            .handle(&packet, context(&config, &link), &mut |_, _| {
                panic!("no routes")
            })
            .reply
            .unwrap();
        let parsed = options(&reply[4..]).unwrap();
        assert_eq!(
            parsed
                .iter()
                .find(|option| option.code == 41)
                .unwrap()
                .value,
            b"CET-1CEST,M3.5.0,M10.5.0/3"
        );
        assert_eq!(
            parsed
                .iter()
                .find(|option| option.code == 42)
                .unwrap()
                .value,
            b"Europe/Berlin"
        );
        assert!(engine.leases().is_empty());
    }

    #[test]
    fn unicast_renew_does_not_allocate_and_unknown_multicast_renew_reports_no_binding() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let mut unicast = context(&config, &link);
        unicast.destination = "2001:db8:1::1".parse().unwrap();
        let reply = engine
            .handle(&packet(5, IA_NA, 1, None), unicast, &mut |_, _| {
                panic!("no routes")
            })
            .reply
            .unwrap();
        assert_eq!(
            options(&reply[4..])
                .unwrap()
                .iter()
                .find(|option| option.code == STATUS)
                .unwrap()
                .value,
            &[0, 5]
        );
        let reply = engine
            .handle(
                &packet(5, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| panic!("no routes"),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_NA), 3);
        assert!(engine.leases().is_empty());
    }

    #[test]
    fn configured_duid_without_iaid_can_move_to_a_new_iaid() {
        let (mut config, link) = fixture();
        config.hosts.push(HostConfig {
            duids: vec![HostDuid {
                duid: CLIENT.to_vec(),
                iaid: None,
            }],
            host_id: 0x123,
            hostname: Some("fixed".into()),
            ..HostConfig::default()
        });
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        let reply = engine
            .handle(
                &packet(3, IA_NA, 2, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_NA), 0);
        assert_eq!(engine.leases().len(), 1);
        assert_eq!(engine.leases()[0].iaid, 2);
        assert_eq!(engine.leases()[0].assigned, 0x123);
    }

    #[test]
    fn allocation_and_infinite_lifetimes_match_the_observed_c_packet() {
        let (config, mut link) = fixture();
        for address in &mut link.addresses {
            address.preferred_until = INFINITE;
            address.valid_until = INFINITE;
        }
        let mut engine = Dhcpv6::default();
        // Exact isolated C fixture observed by tools/odhcpd_baseline.py.
        let duid = [0, 3, 0, 1, 2, 0, 0, 0, 0, 2];
        let mut request = packet(3, IA_NA, 1, None);
        request[8..18].copy_from_slice(&duid);
        let reply = engine
            .handle(&request, context(&config, &link), &mut |_, _| Ok(()))
            .reply
            .unwrap();
        assert_eq!(engine.leases()[0].assigned, 0x9ed);
        let parsed = options(&reply[4..]).unwrap();
        let ia = parsed.iter().find(|option| option.code == IA_NA).unwrap();
        assert_eq!(&ia.value[4..8], &1350u32.to_be_bytes());
        assert_eq!(&ia.value[8..12], &2160u32.to_be_bytes());
        for address in options(&ia.value[12..]).unwrap() {
            assert_eq!(&address.value[16..20], &43200u32.to_be_bytes());
            assert_eq!(&address.value[20..24], &43200u32.to_be_bytes());
        }
        assert_eq!(engine.leases()[0].preferred_until, 2800);
        assert_eq!(engine.leases()[0].valid_until, 5500);
    }

    #[test]
    fn managed_prefix_replacement_removes_the_old_pd_route() {
        let (mut config, mut link) = fixture();
        config.pools[0].ra_flags = 0xc0;
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_PD, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        let old = engine.pending_routes()[0].clone();
        link.addresses[1].address = "fd00:2::1".parse().unwrap();
        let kernel = KernelState {
            links: vec![link],
            routes: vec![old.clone()],
        };
        let mut changes = Vec::new();
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 101_000,
                    unix_seconds: 2_000_000_001,
                },
                &mut |route, add| {
                    changes.push((route.clone(), add));
                    Ok(())
                },
            )
            .unwrap();
        assert!(changes.contains(&(old.clone(), false)));
        assert_eq!(engine.pending_routes().len(), 1);
        assert_ne!(engine.pending_routes()[0], old);
        assert_eq!(
            engine.pending_routes()[0].destination,
            Prefix::new("fd00:2:0:4::".parse().unwrap(), 62).unwrap()
        );
    }

    #[test]
    fn a_shrunken_pool_moves_or_drops_prefixes_outside_it() {
        let (mut config, mut link) = fixture();
        config.pools[0].ra_flags = 0xc0;
        link.addresses[1].length = 56;
        let mut engine = Dhcpv6::default();
        let request = |engine: &mut Dhcpv6, iaid: u32, hint: &str| {
            let hint = LeaseAddress {
                address: hint.parse().unwrap(),
                length: 62,
                preferred_until: 0,
                valid_until: 0,
            };
            engine
                .handle(
                    &packet(3, IA_PD, iaid, Some(hint)),
                    context(&config, &link),
                    &mut |_, _| Ok(()),
                )
                .reply
                .unwrap();
        };
        // a /62 each at subnet IDs 4, 0x20, 0x24, 0x28 and 0x2c
        for (iaid, hint) in [
            (1, "fd00:1:0:4::"),
            (2, "fd00:1:0:20::"),
            (3, "fd00:1:0:24::"),
            (4, "fd00:1:0:28::"),
            (5, "fd00:1:0:2c::"),
        ] {
            request(&mut engine, iaid, hint);
        }
        let held = |engine: &Dhcpv6| {
            // in list order, which ubus and the lease files show as it is
            engine
                .leases()
                .iter()
                .map(|lease| (lease.iaid, lease.assigned))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            held(&engine),
            [(1, 4), (2, 0x20), (3, 0x24), (4, 0x28), (5, 0x2c)]
        );
        // The upstream now delegates a /60: IDs 1 to 15, so three /62s.
        link.addresses[1].length = 60;
        let kernel = KernelState {
            routes: engine.pending_routes().to_vec(),
            links: vec![link.clone()],
        };
        let events = InterfaceEvents {
            addresses: vec![link.index],
            ..InterfaceEvents::default()
        };
        engine.interface_events(&config, &kernel, 101, &events);
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 101_000,
                    unix_seconds: 2_000_000_001,
                },
                &mut |_, _| Ok(()),
            )
            .unwrap();
        assert_eq!(held(&engine), [(1, 4), (5, 8), (4, 12)]);
        let mut destinations: Vec<_> = engine
            .pending_routes()
            .iter()
            .map(|route| route.destination.address)
            .collect();
        destinations.sort_unstable();
        assert_eq!(
            destinations,
            ["fd00:1:0:4::", "fd00:1:0:8::", "fd00:1:0:c::"]
                .map(|address| address.parse::<Ipv6Addr>().unwrap())
        );
        // The dropped binding is unknown on Renew.
        let reply = engine
            .handle(
                &packet(5, IA_PD, 2, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_PD), 3);
    }

    /// `tools/odhcpd_baseline.py --case deprecated` on the exact C: once every
    /// prefix has aged past its preferred lifetime, C still knows the PD
    /// binding and answers Renew with the prefix at 0/0 and T1/T2 from the
    /// lease time, and a new Solicit gets NA and PD assignments without
    /// addresses. Only an address-list change recomputes the border and drops
    /// the prefix.
    #[test]
    fn deprecated_prefixes_keep_bindings_until_the_address_list_changes() {
        let (config, mut link) = fixture();
        let mut engine = Dhcpv6::default();
        let kernel = |link: &Link| KernelState {
            links: vec![link.clone()],
            routes: Vec::new(),
        };
        let all = InterfaceEvents {
            all: true,
            ..InterfaceEvents::default()
        };
        engine.interface_events(&config, &kernel(&link), 100, &all);
        engine
            .handle(
                &packet(3, IA_PD, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        let old = engine.leases()[0].addresses[0].clone();
        for address in &mut link.addresses {
            address.preferred_until = 50;
            address.flags |= 0x20;
        }
        let exchange = |engine: &mut Dhcpv6, link: &Link, message, kind, iaid, old| {
            let reply = engine
                .handle(
                    &packet(message, kind, iaid, old),
                    context(&config, link),
                    &mut |_, _| Ok(()),
                )
                .reply
                .unwrap();
            let parsed = options(&reply[4..]).unwrap();
            let ia = parsed
                .iter()
                .find(|option| option.code == kind)
                .unwrap()
                .value;
            let items: Vec<_> = options(&ia[12..])
                .unwrap()
                .iter()
                .map(|option| (option.code, option.value.to_vec()))
                .collect();
            (ia[4..12].to_vec(), items)
        };
        let timers = [1350u32.to_be_bytes(), 2160u32.to_be_bytes()].concat();
        let mut zero = vec![0; 8];
        zero.push(old.length);
        zero.extend_from_slice(&old.address.octets());
        assert_eq!(
            exchange(&mut engine, &link, 5, IA_PD, 1, Some(old.clone())),
            (timers.clone(), vec![(IA_PREFIX, zero)])
        );
        for (kind, iaid) in [(IA_NA, 2), (IA_PD, 3)] {
            assert_eq!(
                exchange(&mut engine, &link, 1, kind, iaid, None),
                (timers.clone(), Vec::new())
            );
        }
        let changed = InterfaceEvents {
            addresses: vec![link.index],
            ..InterfaceEvents::default()
        };
        engine.interface_events(&config, &kernel(&link), 100, &changed);
        let status = |code: u16| (STATUS, code.to_be_bytes().to_vec());
        assert_eq!(
            exchange(&mut engine, &link, 5, IA_PD, 1, Some(old)),
            (vec![0; 8], vec![status(3)])
        );
        assert_eq!(
            exchange(&mut engine, &link, 1, IA_PD, 3, None),
            (vec![0; 8], vec![status(6)])
        );
        assert_eq!(
            exchange(&mut engine, &link, 1, IA_NA, 2, None),
            (timers, Vec::new())
        );
    }

    #[test]
    fn partial_pd_install_failure_keeps_failed_cleanup_for_retry() {
        let (config, mut link) = fixture();
        let mut second = link.addresses[1].clone();
        second.address = "fd00:2::1".parse().unwrap();
        link.addresses.push(second);
        let mut engine = Dhcpv6::default();
        let mut installs = 0;
        let reply = engine
            .handle(
                &packet(3, IA_PD, 1, None),
                context(&config, &link),
                &mut |_, add| {
                    if add {
                        installs += 1;
                    }
                    if add && installs == 1 {
                        Ok(())
                    } else {
                        Err(io::Error::other("injected install/cleanup failure"))
                    }
                },
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_PD), 6);
        assert!(engine.leases().is_empty());
        assert_eq!(engine.pending_routes().len(), 1);
        let kernel = KernelState {
            links: vec![link],
            routes: engine.pending_routes().to_vec(),
        };
        let mut deletes = 0;
        engine
            .reconcile(
                &config,
                &kernel,
                Clock {
                    monotonic_ms: 101_000,
                    unix_seconds: 2_000_000_001,
                },
                &mut |_, add| {
                    assert!(!add);
                    deletes += 1;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(deletes, 1);
        assert!(engine.pending_routes().is_empty());
    }

    #[test]
    fn adding_a_host_replaces_the_prior_dynamic_binding_on_request() {
        let (mut config, link) = fixture();
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        config.hosts.push(HostConfig {
            duids: vec![HostDuid {
                duid: CLIENT.to_vec(),
                iaid: Some(1),
            }],
            host_id: 0x234,
            hostname: Some("new-host".into()),
            ..HostConfig::default()
        });
        let reply = engine
            .handle(
                &packet(5, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert_eq!(ia_status(&reply, IA_NA), 3);
        assert!(engine.leases().is_empty());
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert_eq!(engine.leases()[0].assigned, 0x234);
        assert_eq!(
            engine.leases()[0].hostname.as_deref(),
            Some(b"new-host".as_slice())
        );
        assert!(engine.leases()[0].is_static);
    }

    #[test]
    fn declined_iid_keeps_current_ubus_addresses_without_a_bound_lease() {
        use owrt_ubus::{convert::fields_to_json, json::Json};
        let (config, mut link) = fixture();
        let mut engine = Dhcpv6::default();
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        let assigned = engine.leases()[0].assigned;
        engine
            .handle(
                &packet(9, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| panic!("NA has no routes"),
            )
            .reply
            .unwrap();
        assert_eq!(engine.leases()[0].addresses.len(), 2);
        link.addresses[0].address = "2001:db8:2::1".parse().unwrap();
        link.addresses[1].address = "fd00:2::1".parse().unwrap();
        let clock = context(&config, &link).clock;
        let kernel = KernelState {
            links: vec![link.clone()],
            routes: Vec::new(),
        };
        engine
            .reconcile(&config, &kernel, clock, &mut |_, _| {
                panic!("NA has no routes")
            })
            .unwrap();
        let json = fields_to_json(&crate::leases::ubus_leases(
            engine.leases(),
            &[link.name.clone()],
            clock,
        ))
        .unwrap();
        let entry = &json
            .get("device")
            .unwrap()
            .get("br-lan")
            .unwrap()
            .get("leases")
            .unwrap()
            .as_array()
            .unwrap()[0];
        assert_eq!(
            entry.get("duid").unwrap().as_str(),
            Some("00000000000000000000")
        );
        assert_eq!(entry.get("flags"), Some(&Json::Array(Vec::new())));
        assert_eq!(entry.get("valid"), Some(&Json::Int(3600)));
        let addresses = entry.get("ipv6-addr").unwrap().as_array().unwrap();
        assert_eq!(addresses.len(), 2);
        for (address, prefix) in addresses.iter().zip(["2001:db8:2", "fd00:2"]) {
            assert_eq!(
                address.get("address").unwrap().as_str().unwrap(),
                format!("{prefix}::{assigned:x}")
            );
            assert_eq!(address.get("preferred-lifetime"), Some(&Json::Int(2700)));
            assert_eq!(address.get("valid-lifetime"), Some(&Json::Int(3600)));
        }
        assert!(!engine.leases()[0].bound);
        engine
            .handle(
                &packet(3, IA_NA, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            )
            .reply
            .unwrap();
        assert!(engine
            .leases()
            .iter()
            .any(|lease| lease.bound && lease.assigned != assigned));
    }

    #[test]
    fn decline_quarantines_a_named_host_without_a_fixed_iid() {
        for fixed in [0, 0x234] {
            let (mut config, link) = fixture();
            config.hosts.push(HostConfig {
                duids: vec![HostDuid {
                    duid: CLIENT.to_vec(),
                    iaid: None,
                }],
                host_id: fixed,
                hostname: Some("named-host".into()),
                ..HostConfig::default()
            });
            let mut engine = Dhcpv6::default();
            engine
                .handle(
                    &packet(3, IA_NA, 1, None),
                    context(&config, &link),
                    &mut |_, _| Ok(()),
                )
                .reply
                .unwrap();
            engine
                .handle(
                    &packet(9, IA_NA, 1, None),
                    context(&config, &link),
                    &mut |_, _| Ok(()),
                )
                .reply
                .unwrap();
            let kernel = KernelState {
                links: vec![link.clone()],
                routes: Vec::new(),
            };
            engine
                .reconcile(
                    &config,
                    &kernel,
                    context(&config, &link).clock,
                    &mut |_, _| Ok(()),
                )
                .unwrap();
            assert_eq!(engine.leases().len(), usize::from(fixed == 0));
            if fixed == 0 {
                assert!(engine.leases()[0].is_static);
                assert!(!engine.leases()[0].bound);
                assert_eq!(engine.leases()[0].addresses.len(), 2);
                assert_eq!(remaining(engine.leases()[0].valid_until, 100), 3600);
            }
        }
    }

    #[test]
    fn interface_down_clears_na_and_pd_and_retries_failed_route_cleanup() {
        let (config, mut link) = fixture();
        let mut engine = Dhcpv6::default();
        for kind in [IA_NA, IA_PD] {
            engine
                .handle(
                    &packet(3, kind, 1, None),
                    context(&config, &link),
                    &mut |_, _| Ok(()),
                )
                .reply
                .unwrap();
        }
        assert_eq!(engine.leases().len(), 2);
        link.flags &= !0x40;
        let clock = context(&config, &link).clock;
        let kernel = KernelState {
            links: vec![link],
            routes: engine.pending_routes().to_vec(),
        };
        assert!(engine
            .reconcile(&config, &kernel, clock, &mut |_, add| {
                assert!(!add);
                Err(io::Error::other("injected delete failure"))
            })
            .is_err());
        assert!(engine.leases().is_empty());
        assert_eq!(engine.pending_routes().len(), 1);
        let mut retries = 0;
        engine
            .reconcile(&config, &kernel, clock, &mut |_, add| {
                assert!(!add);
                retries += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(retries, 1);
        assert!(engine.pending_routes().is_empty());
    }

    #[test]
    fn reply_presence_is_independent_of_the_c_statefile_event_boundary() {
        let (config, link) = fixture();
        let without_ia = |message| {
            let mut bytes = vec![message, 1, 2, 3];
            push_option(&mut bytes, CLIENT_ID, CLIENT);
            bytes
        };
        let mut no_duid = vec![3, 1, 2, 3];
        no_duid.extend_from_slice(&packet(3, IA_NA, 1, None)[18..]);
        let old_address = |address| {
            Some(LeaseAddress {
                address,
                length: 128,
                preferred_until: 1000,
                valid_until: 2000,
            })
        };
        // C dhcpv6.c:783 bypasses the IA handler for UseMulticast; :822
        // bypasses it for Information Request. IA handler :1434 is reached
        // even for an empty Rebind that the outer handler does not transmit.
        let cases = [
            ("information request", vec![11, 1, 2, 3], false, true, false),
            (
                "unicast request",
                packet(3, IA_NA, 1, None),
                true,
                true,
                false,
            ),
            ("no DUID request", no_duid, false, true, false),
            (
                "unknown renew",
                packet(5, IA_NA, 1, None),
                false,
                true,
                true,
            ),
            ("empty request", without_ia(3), false, true, true),
            ("empty rebind", without_ia(6), false, false, true),
            ("empty confirm", without_ia(4), false, true, true),
            (
                "confirm IA without address",
                packet(4, IA_NA, 1, None),
                false,
                false,
                false,
            ),
            (
                "confirm unbound on-link",
                packet(4, IA_NA, 1, old_address("2001:db8:1::123".parse().unwrap())),
                false,
                false,
                false,
            ),
            (
                "confirm off-link",
                packet(4, IA_NA, 1, old_address("2001:db8:9::123".parse().unwrap())),
                false,
                true,
                true,
            ),
        ];
        for (name, bytes, unicast, replies, writes) in cases {
            let mut engine = Dhcpv6::default();
            let mut ctx = context(&config, &link);
            if unicast {
                ctx.destination = "2001:db8:1::1".parse().unwrap();
            }
            let outcome = engine.handle(&bytes, ctx, &mut |_, _| panic!("no PD routes"));
            assert_eq!(outcome.reply.is_some(), replies, "{name}: reply");
            assert_eq!(outcome.write_state, writes, "{name}: statefile event");
            assert!(engine.leases().is_empty(), "{name}");
        }
    }

    #[test]
    fn confirm_aborts_on_any_unbound_on_link_ia_without_a_statefile_event() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let bound = engine.handle(
            &packet(3, IA_NA, 1, None),
            context(&config, &link),
            &mut |_, _| Ok(()),
        );
        assert!(bound.reply.is_some() && bound.write_state);
        let address = engine.leases()[0].addresses[0].clone();
        let mut confirm = packet(4, IA_NA, 1, Some(address.clone()));
        let accepted = engine.handle(&confirm, context(&config, &link), &mut |_, _| Ok(()));
        assert!(accepted.reply.is_some() && accepted.write_state);
        // Same client, a second on-link IAID without a binding: C returns from
        // inside its IA loop, even after the first IA was confirmed.
        confirm.extend_from_slice(&packet(4, IA_NA, 2, Some(address))[18..]);
        let ignored = engine.handle(&confirm, context(&config, &link), &mut |_, _| Ok(()));
        assert!(ignored.reply.is_none());
        assert!(!ignored.write_state);
        assert_eq!(engine.leases().len(), 1);
    }

    #[test]
    fn existing_na_and_pd_resolve_reloaded_default_without_losing_host_overrides() {
        for kind in [IA_NA, IA_PD] {
            for host_policy in [None, Some(None), Some(Some(900))] {
                let (mut config, link) = fixture();
                config.pools[0].lease_time = 600;
                if let Some(lease_time) = host_policy {
                    config.hosts.push(HostConfig {
                        duids: vec![HostDuid {
                            duid: CLIENT.to_vec(),
                            iaid: Some(1),
                        }],
                        hostname: Some("named-client".into()),
                        lease_time,
                        ..HostConfig::default()
                    });
                }
                let mut engine = Dhcpv6::default();
                let initial = engine.handle(
                    &packet(3, kind, 1, None),
                    context(&config, &link),
                    &mut |_, _| Ok(()),
                );
                assert!(initial.reply.is_some());
                let assigned = engine.leases()[0].assigned;
                for default in [1200, 300] {
                    config.pools[0].lease_time = default;
                    let promised = (
                        engine.leases()[0].preferred_until,
                        engine.leases()[0].valid_until,
                    );
                    let kernel = KernelState {
                        links: vec![link.clone()],
                        routes: engine.pending_routes().to_vec(),
                    };
                    engine
                        .reconcile(
                            &config,
                            &kernel,
                            context(&config, &link).clock,
                            &mut |_, _| Ok(()),
                        )
                        .unwrap();
                    assert_eq!(
                        (
                            engine.leases()[0].preferred_until,
                            engine.leases()[0].valid_until
                        ),
                        promised
                    );
                    let lifetime: u32 = host_policy.flatten().unwrap_or(default);
                    for message in [5, 6] {
                        let reply = engine
                            .handle(
                                &packet(message, kind, 1, None),
                                context(&config, &link),
                                &mut |_, _| Ok(()),
                            )
                            .reply
                            .unwrap();
                        let parsed = options(&reply[4..]).unwrap();
                        let ia = parsed.iter().find(|option| option.code == kind).unwrap();
                        assert_eq!(&ia.value[4..8], &(lifetime / 2).to_be_bytes());
                        assert_eq!(&ia.value[8..12], &(lifetime * 8 / 10).to_be_bytes());
                        let resources = options(&ia.value[12..]).unwrap();
                        assert!(!resources.is_empty());
                        for resource in resources {
                            let offset = if kind == IA_NA { 16 } else { 0 };
                            assert_eq!(
                                resource.code,
                                if kind == IA_NA { IA_ADDR } else { IA_PREFIX }
                            );
                            assert_eq!(
                                &resource.value[offset..offset + 4],
                                &lifetime.to_be_bytes(),
                                "kind={kind} message={message} policy={host_policy:?}"
                            );
                            assert_eq!(
                                &resource.value[offset + 4..offset + 8],
                                &lifetime.to_be_bytes()
                            );
                        }
                        assert_eq!(engine.leases()[0].assigned, assigned);
                    }
                }
            }
        }
    }

    #[test]
    fn old_pd_128_withdrawal_keeps_iaprefix_type_in_renew_and_rebind() {
        for kind in [IA_NA, IA_PD] {
            let (config, link) = fixture();
            let mut engine = Dhcpv6::default();
            engine.handle(
                &packet(3, kind, 1, None),
                context(&config, &link),
                &mut |_, _| Ok(()),
            );
            let old: Ipv6Addr = "fd12:3456:789a:4::1234".parse().unwrap();
            for message in [5, 6] {
                // Construct the request independently from the product encoder:
                // IA_PD may carry an old IAPREFIX with a /128 length.
                let mut request = vec![message, 1, 2, 3];
                push_option(&mut request, CLIENT_ID, CLIENT);
                let mut ia = 1u32.to_be_bytes().to_vec();
                ia.extend_from_slice(&[0; 8]);
                let mut resource = Vec::new();
                if kind == IA_NA {
                    resource.extend_from_slice(&old.octets());
                }
                resource.extend_from_slice(&600u32.to_be_bytes());
                resource.extend_from_slice(&600u32.to_be_bytes());
                if kind == IA_PD {
                    resource.push(128);
                    resource.extend_from_slice(&old.octets());
                }
                push_option(
                    &mut ia,
                    if kind == IA_NA { IA_ADDR } else { IA_PREFIX },
                    &resource,
                );
                push_option(&mut request, kind, &ia);
                let reply = engine
                    .handle(&request, context(&config, &link), &mut |_, _| Ok(()))
                    .reply
                    .unwrap();
                let parsed = options(&reply[4..]).unwrap();
                let ia = parsed.iter().find(|option| option.code == kind).unwrap();
                let resources = options(&ia.value[12..]).unwrap();
                assert!(resources.len() >= 2);
                assert!(resources
                    .iter()
                    .all(|option| option.code == if kind == IA_NA { IA_ADDR } else { IA_PREFIX }));
                let withdrawn = resources.last().unwrap().value;
                if kind == IA_NA {
                    assert_eq!(&withdrawn[..16], &old.octets());
                    assert_eq!(&withdrawn[16..], &[0; 8]);
                } else {
                    assert_eq!(&withdrawn[..8], &[0; 8]);
                    assert_eq!(withdrawn[8], 128);
                    assert_eq!(&withdrawn[9..], &old.octets());
                }
            }
        }
    }

    #[test]
    fn ia_reply_limit_overflow_does_not_install_orphan_routes() {
        let (config, link) = fixture();
        let mut engine = Dhcpv6::default();
        let mut request = vec![3, 1, 2, 3];
        push_option(&mut request, CLIENT_ID, CLIENT);
        for iaid in 1u32..=20 {
            let mut ia = Vec::new();
            ia.extend_from_slice(&iaid.to_be_bytes());
            ia.extend_from_slice(&[0; 8]);
            push_option(&mut request, IA_PD, &ia);
        }
        let mut applied_adds = 0usize;
        let outcome = engine.handle(&request, context(&config, &link), &mut |_, add| {
            if add {
                applied_adds += 1;
            }
            Ok(())
        });
        assert!(outcome.reply.is_some());
        assert!(engine.leases().len() < 20);
        assert_eq!(
            applied_adds,
            engine.leases().len(),
            "overflowing IA_PDs must not install routes without committing leases"
        );
    }

    #[test]
    fn max_udp_payload_overflow_rolls_back_routes_and_leases() {
        let (mut config, link) = fixture();
        config.enable_tz = true;
        config.timezone = Some("x".repeat(MAX_UDP_PAYLOAD));
        let mut engine = Dhcpv6::default();
        let mut request = packet(3, IA_PD, 1, None);
        push_option(&mut request, ORO, &41u16.to_be_bytes());
        let mut net_routes = 0isize;
        let outcome = engine.handle(&request, context(&config, &link), &mut |_, add| {
            net_routes += if add { 1 } else { -1 };
            Ok(())
        });
        assert!(outcome.reply.is_none());
        assert!(!outcome.write_state);
        assert!(engine.leases().is_empty());
        assert_eq!(net_routes, 0);
    }

    #[test]
    fn multi_ia_ignore_v6_early_return_rolls_back_prior_routes_and_leases() {
        let (mut config, link) = fixture();
        config.hosts.push(HostConfig {
            duids: vec![HostDuid {
                duid: CLIENT.to_vec(),
                iaid: Some(2),
            }],
            ignore_v6: true,
            ..HostConfig::default()
        });
        let mut engine = Dhcpv6::default();
        let mut request = packet(3, IA_PD, 1, None);
        let mut ia2 = Vec::new();
        ia2.extend_from_slice(&2u32.to_be_bytes());
        ia2.extend_from_slice(&[0; 8]);
        push_option(&mut request, IA_PD, &ia2);
        let mut net_routes = 0isize;
        let outcome = engine.handle(&request, context(&config, &link), &mut |_, add| {
            net_routes += if add { 1 } else { -1 };
            Ok(())
        });
        assert!(outcome.reply.is_none());
        assert!(!outcome.write_state);
        assert!(engine.leases().is_empty());
        assert_eq!(net_routes, 0);
    }
}
